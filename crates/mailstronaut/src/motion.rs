//! How things move: briefly, once, and only to show what became of what.
//!
//! Everything here ends by itself and then asks for no more frames. Kit reads from the desktop
//! whether motion should be reduced, and then all of it is where it ends from the start.

use std::time::Duration;

use gpui::{
    Animation, AnimationElement, AnimationExt as _, ElementId, IntoElement, Pixels, SpringConfig,
    SpringState, Styled,
};

/// Something that comes, or goes somewhere else.
pub const LONG: Duration = Duration::from_millis(250);
/// Something that goes. It is out of the way before the rest has taken its place.
pub const SHORT: Duration = Duration::from_millis(150);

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

/// Fades in where it stands, rising the last few pixels. It takes its whole room at once, so
/// that nothing around it moves. A new `id` plays it again.
pub fn arrive<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    from: Pixels,
    element: E,
) -> AnimationElement<E> {
    let animation = Animation::new(LONG).with_easing(settle);
    element.with_animation(id, animation, move |element, progress| {
        element.top(from * (1. - progress)).opacity(progress)
    })
}
