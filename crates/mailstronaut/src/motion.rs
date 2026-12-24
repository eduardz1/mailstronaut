//! How things move: briefly, once, and only to show what became of what.
//!
//! Everything here ends by itself and then asks for no more frames. Kit reads from the desktop
//! whether motion should be reduced, and then all of it is where it ends from the start.

use std::{
    fmt::Debug,
    ops::{Add, Mul, Sub},
    time::Duration,
};

use gpui::component::animation::cubic_bezier;
use gpui::{
    Animation, AnimationElement, AnimationExt as _, AnyElement, App, Bounds, ElementId,
    IntoElement, Pixels, SpringConfig, SpringState, Styled, Window, point, px, size,
};

/// Something that comes, or goes somewhere else.
pub const LONG: Duration = Duration::from_millis(250);
/// Something that goes. It is out of the way before the rest has taken its place.
pub const SHORT: Duration = Duration::from_millis(150);

/// A message that was sent. It has the whole window to cross and holds up nothing.
pub const FOLD: Duration = Duration::from_millis(420);

/// Set down with care: it gets under way within a few frames, and takes its time to arrive.
pub fn folding(progress: f32) -> f32 {
    cubic_bezier(0.3, 0., 0.1, 1.)(progress)
}

/// How much is done of what goes on between two moments of a longer motion.
pub fn part(progress: f32, from: f32, to: f32) -> f32 {
    ((progress - from) / (to - from)).clamp(0., 1.)
}

/// Where something is on its way from one place to another.
pub fn between<T>(from: Bounds<T>, to: Bounds<T>, progress: f32) -> Bounds<T>
where
    T: Copy
        + Debug
        + Default
        + PartialEq
        + Add<Output = T>
        + Sub<Output = T>
        + Mul<f32, Output = T>,
{
    let mix = |from: T, to: T| from + (to - from) * progress;
    Bounds::new(
        point(
            mix(from.origin.x, to.origin.x),
            mix(from.origin.y, to.origin.y),
        ),
        size(
            mix(from.size.width, to.size.width),
            mix(from.size.height, to.size.height),
        ),
    )
}

/// Fast at first, and slow where it ends.
pub fn settle(progress: f32) -> f32 {
    1. - (1. - progress.clamp(0., 1.)).powi(3)
}

pub const fn at_rest() -> SpringState {
    SpringState {
        position: 0.,
        velocity: 0.,
    }
}

/// Where something that was `off` its place is after a while. It goes there as on a spring that
/// never swings past the end, and what is left after [`LONG`] is less than a pixel.
pub fn sprung(off: SpringState, after: Duration) -> SpringState {
    const PULL: f32 = 32.;
    if after >= LONG {
        return at_rest();
    }
    SpringConfig::new(PULL * PULL, 2. * PULL, 1.).step(off, 0., after.as_secs_f32())
}

/// Gets clear where it stands, rising the last few pixels. It takes its whole room at once, so
/// that nothing around it moves. A new `id` plays it again.
pub fn arrive<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    from: Pixels,
    element: E,
) -> AnimationElement<E> {
    let animation = Animation::new(LONG).with_easing(settle);
    element.with_animation(id, animation, move |element, progress| {
        // It is never quite gone, as a frame of nothing would be seen as a flash.
        element
            .top(from * (1. - progress))
            .opacity(0.6f32.mul_add(progress, 0.4))
    })
}

/// A number which turns over when it changes: up when there are more, and down when fewer.
pub fn turning<E: Styled + IntoElement + 'static>(
    id: String,
    count: usize,
    element: E,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // The number, how often it has changed, and where it comes from.
    let last = window.use_keyed_state(id, cx, |_, _| (count, 0_usize, px(0.)));
    let (_, turns, from) = last.update(cx, |last, _| {
        if last.0 != count {
            let from = if count > last.0 { px(9.) } else { px(-9.) };
            *last = (count, last.1 + 1, from);
        }
        *last
    });
    if turns == 0 {
        element.into_any_element()
    } else {
        arrive(("turn", turns), from, element).into_any_element()
    }
}
