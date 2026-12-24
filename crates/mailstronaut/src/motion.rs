//! How things move: briefly, once, and only to show what became of what.
//!
//! Everything here ends by itself and then asks for no more frames. Kit reads from the desktop
//! whether motion should be reduced, and then all of it is where it ends from the start.

use std::time::Duration;

use gpui::{
    Animation, AnimationElement, AnimationExt as _, ElementId, IntoElement, Pixels, Styled,
};

/// Something that comes, or goes somewhere else.
pub const LONG: Duration = Duration::from_millis(220);

/// Fast at first, and slow where it ends.
pub fn settle(progress: f32) -> f32 {
    1. - (1. - progress.clamp(0., 1.)).powi(3)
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
