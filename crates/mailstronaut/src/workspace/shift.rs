//! How the panes get to their places when the window takes another shape, or one of them its room.
//!
//! Each is laid out where it belongs from the first frame on, and drawn on its way there from the
//! part of the window that it had. A desktop that tiles stretches the picture of a window from its
//! old place to the new one, so its first new picture has to divide the window as the last did.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Instant,
};

use gpui::component::resizable::ResizablePanelGroup;
use gpui::{
    AnyElement, App, Background, Bounds, ContentMask, Element, ElementId, Empty, GlobalElementId,
    InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, ParentElement as _, Pixels,
    Point, Size, Style, Styled as _, Window, div, fill, point, px, relative, size,
};

use super::Layout;
use crate::motion::{LONG, between, settle};

/// A window that is resized by hand changes by less from frame to frame, and is followed at once.
const JUMP: Pixels = px(64.);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Pane {
    Folders,
    List,
    /// The open message, or a page that is not the mail.
    Page,
    /// The sheet of the open message, which moves within its pane.
    Letter,
}

/// Where panes are, as parts of the window.
type Places = HashMap<Pane, Bounds<f32>>;

#[derive(Default)]
pub(super) struct Shift {
    last: Option<(Layout, Size<Pixels>, bool)>,
    /// How the window was laid out before, when that ended, and where everything was.
    from: Option<(Layout, Instant, Places)>,
    drawn: Rc<Drawn>,
}

#[derive(Default)]
struct Drawn {
    /// Where everything was drawn last.
    places: RefCell<Places>,
    /// How far what is drawn now is from where it was laid out.
    off: Cell<Point<Pixels>>,
}

impl Shift {
    /// Take down how the window is laid out now, and whether an answer is written in it, which
    /// takes the room of the list in some. Whether everything sets out for other places.
    pub(super) fn follow(
        &mut self,
        layout: Layout,
        window: Size<Pixels>,
        answering: bool,
        still: bool,
    ) -> bool {
        let now = Instant::now();
        let mut places = self.drawn.places.borrow_mut();
        let drawn = places.clone();
        // The letter only says where it is when the pane around it is drawn again.
        places.retain(|pane, _| *pane == Pane::Letter);
        drop(places);
        let mut leaves = false;
        if let Some((before, size, answered)) = self.last.replace((layout, window, answering)) {
            let jump = (size.width - window.width)
                .abs()
                .max((size.height - window.height).abs());
            let other = jump >= JUMP || !before.like(layout) || answered != answering;
            leaves = !still && !drawn.is_empty() && other;
            if leaves {
                self.from = Some((before, now, drawn));
            }
        }
        self.from
            .take_if(|(_, since, _)| still || now.duration_since(*since) >= LONG);
        leaves
    }

    /// The layout the window had, while something is on its way from it.
    pub(super) fn before(&self) -> Option<Layout> {
        self.from.as_ref().map(|(layout, ..)| *layout)
    }

    /// The lines between panes are where these will be, so they come when all have arrived.
    pub(super) fn lines(&self, panes: ResizablePanelGroup) -> ResizablePanelGroup {
        if self.from.is_some() {
            panes.with_handle_appearance(Rc::new(|_, _, _| Some(Empty.into_any_element())))
        } else {
            panes
        }
    }

    /// A pane that has gone is seen until the others have taken its place: draw it below them.
    pub(super) fn left(&self, pane: Pane, element: impl IntoElement) -> Option<impl IntoElement> {
        let (.., places) = self.from.as_ref()?;
        let place = places.get(&pane)?;
        Some(
            div()
                // What takes its place can have the same buttons.
                .id(("leaving-pane", pane as usize))
                .absolute()
                .left(relative(place.origin.x))
                .top(relative(place.origin.y))
                .w(relative(place.size.width))
                .h(relative(place.size.height))
                .overflow_hidden()
                .child(element),
        )
    }

    /// Draw a pane, which fills the place that it is in, on its way there.
    pub(super) fn draw(
        &self,
        pane: Pane,
        behind: Option<Background>,
        element: impl IntoElement,
    ) -> impl IntoElement {
        let from = self.from.as_ref().and_then(|(_, since, places)| {
            let gone = since.elapsed().as_secs_f32() / LONG.as_secs_f32();
            Some((*places.get(&pane)?, settle(gone)))
        });
        Moving {
            pane,
            from,
            behind,
            drawn: self.drawn.clone(),
            element: element.into_any_element(),
        }
    }
}

/// A pane and where it comes from. It is cut off where its place ends for now, and what it does
/// not fill yet has the colour behind it.
struct Moving {
    pane: Pane,
    from: Option<(Bounds<f32>, f32)>,
    /// Where it does not reach yet. None for what moves within another.
    behind: Option<Background>,
    drawn: Rc<Drawn>,
    element: AnyElement,
}

impl Element for Moving {
    type RequestLayoutState = ();
    /// Where it is on its way, and how large it is itself.
    type PrepaintState = Option<(Bounds<Pixels>, Size<Pixels>)>;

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
        if self.pane != Pane::Letter {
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
        let whole = window.viewport_size();
        let off = self.drawn.off.get();
        let place = bounds - off;
        let part = Bounds::new(
            point(place.origin.x / whole.width, place.origin.y / whole.height),
            size(
                place.size.width / whole.width,
                place.size.height / whole.height,
            ),
        );
        let now = self.from.map(|(from, gone)| between(from, part, gone));
        let mut places = self.drawn.places.borrow_mut();
        places.insert(self.pane, now.unwrap_or(part));
        drop(places);
        let Some(now) = now else {
            self.element.prepaint(window, cx);
            return None;
        };
        let at = Bounds::new(
            point(whole.width * now.origin.x, whole.height * now.origin.y),
            size(whole.width * now.size.width, whole.height * now.size.height),
        );
        self.drawn.off.set(at.origin - place.origin);
        window.with_content_mask(Some(ContentMask { bounds: at }), |window| {
            window.with_element_offset(at.origin - bounds.origin, |window| {
                self.element.prepaint(window, cx);
            });
        });
        self.drawn.off.set(off);
        Some((at, bounds.size))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        place: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(((at, own), (_, gone))) = place.zip(self.from) else {
            self.element.paint(window, cx);
            return;
        };
        if let Some(behind) = self.behind {
            // It lies higher than the others as long as it moves.
            let mut edge = crate::look::edge(cx);
            edge.color = edge.color.opacity(4. * gone * (1. - gone));
            window.paint_layer(|window| {
                window.paint_drop_shadows(at, gpui::Corners::default(), &[edge]);
                // Beside it and below it, as its own background can be of glass.
                for corner in [point(own.width, px(0.)), point(px(0.), own.height)] {
                    let mut rest = Bounds::from_corners(at.origin + corner, at.bottom_right());
                    if corner.x > px(0.) {
                        rest.size.height = rest.size.height.min(own.height);
                    }
                    if rest.size.width > px(0.) && rest.size.height > px(0.) {
                        window.paint_quad(fill(rest, behind));
                    }
                }
            });
        }
        window.with_content_mask(Some(ContentMask { bounds: at }), |window| {
            self.element.paint(window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Size<Pixels> = size(px(1904.), px(1152.));
    const HALF: Size<Pixels> = size(px(948.), px(1152.));

    fn list(shift: &Shift, left: f32) {
        let place = Bounds::new(point(left, 0.), size(0.2, 1.));
        shift.drawn.places.borrow_mut().insert(Pane::List, place);
    }

    /// Whether everything sets out for new places in a window which now has this size.
    fn follow(shift: &mut Shift, window: Size<Pixels>, still: bool) -> bool {
        shift.follow(Layout::fitting(window), window, false, still)
    }

    #[test]
    fn panes_set_out_from_where_they_were_drawn_last() {
        let mut shift = Shift::default();
        assert!(
            !follow(&mut shift, FULL, false),
            "a new window is just there"
        );
        list(&shift, 0.1);
        assert!(!follow(&mut shift, FULL, false));
        list(&shift, 0.1);
        assert!(follow(&mut shift, HALF, false));
        assert_eq!(shift.before(), Some(Layout::fitting(FULL)));
        // The next change comes when they are halfway.
        list(&shift, 0.07);
        assert!(!follow(&mut shift, HALF, false));
        list(&shift, 0.06);
        assert!(follow(&mut shift, FULL, false));
        let (.., from) = shift.from.expect("on their way");
        assert!((from[&Pane::List].origin.x - 0.06).abs() < f32::EPSILON);
    }

    #[test]
    fn a_window_resized_by_hand_is_followed_at_once() {
        let mut shift = Shift::default();
        let mut width = FULL.width;
        let mut departures = 0;
        while width > px(700.) {
            departures += usize::from(follow(&mut shift, size(width, FULL.height), false));
            list(&shift, 0.1);
            width -= px(12.);
        }
        // Only where something gets another place.
        assert!((1..=4).contains(&departures), "{departures}");
    }

    #[test]
    fn nothing_moves_where_motion_is_reduced() {
        let mut shift = Shift::default();
        follow(&mut shift, FULL, true);
        list(&shift, 0.1);
        assert!(!follow(&mut shift, HALF, true));
        assert_eq!(shift.before(), None);
    }
}
