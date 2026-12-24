//! How near a deadline is, as a form and a colour. The words beside it say the same.

use std::f32::consts::TAU;

use chrono::NaiveDate;
use gpui::{
    App, Hsla, IntoElement, ParentElement as _, PathBuilder, Pixels, Styled as _, canvas, div,
    point, px,
};

/// Deadlines further away than this all look alike.
const FAR: f32 = 14.;

/// The day of a stored deadline, which is an ISO local date with or without a time.
pub fn day(due: &str) -> Option<NaiveDate> {
    due.split(['T', ' ']).next()?.parse().ok()
}

/// From 0, far away, to 1, today or in the past.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearness(f32);

impl Nearness {
    pub fn of(day: NaiveDate, today: NaiveDate) -> Self {
        let days = u16::try_from((day - today).num_days().max(0)).unwrap_or(u16::MAX);
        Self(1. - (f32::from(days) / FAR).min(1.))
    }

    /// The colour of the ring.
    pub fn colour(self, cx: &App) -> Hsla {
        crate::look::nearing(self.0, cx).0
    }

    /// Behind the words. It covers what is under it, so that it looks the same on every row.
    pub fn behind(self, cx: &App) -> Hsla {
        crate::look::nearing(self.0, cx).1
    }

    /// A ring that closes as the day comes nearer.
    pub fn ring(self, size: Pixels, cx: &App) -> impl IntoElement + use<> {
        let colour = self.colour(cx);
        let part = self.0;
        div()
            .flex_none()
            .size(size)
            .rounded_full()
            .border(size * 0.17)
            .border_color(colour.opacity(if part < 1. { 0.45 } else { 1. }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        if !(0.01..1.).contains(&part) {
                            return;
                        }
                        // The canvas fills the inside of the border.
                        let width = size * 0.17;
                        let radius = (size - width) / 2.;
                        let at = |part: f32| {
                            let (sin, cos) = (part * TAU).sin_cos();
                            bounds.center() + point(radius * sin, -radius * cos)
                        };
                        let mut path = PathBuilder::stroke(width);
                        path.move_to(at(0.));
                        path.arc_to(point(radius, radius), px(0.), part > 0.5, true, at(part));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, colour);
                        }
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deadline_comes_nearer_until_its_day_and_then_stays() {
        let on = |day: &str| {
            let today = "2026-11-04".parse().expect("a date");
            Nearness::of(super::day(day).expect("a date"), today).0
        };
        assert!(on("2027-03-01") <= 0.);
        assert!(on("2026-11-12") < on("2026-11-06T09:00"));
        assert!(on("2026-11-06") < on("2026-11-05"));
        assert!(on("2026-11-04") >= 1. && on("2026-10-01") >= 1.);
        assert_eq!(super::day("not a date"), None);
    }
}
