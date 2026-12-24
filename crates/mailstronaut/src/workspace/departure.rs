//! The moment a message has been sent.

use std::time::Instant;

use gpui::assets::IconName as AssetIcon;
use gpui::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui::{
    Animation, AnimationExt as _, App, IntoElement, ParentElement as _, PathBuilder, Styled as _,
    canvas, div, linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px,
    relative,
};

use super::Workspace;
use crate::motion::{LONG, settle};

/// How many messages were sent, and when the last one was.
#[derive(Default)]
pub(super) struct Departures {
    sent: usize,
    last: Option<Instant>,
}

impl Departures {
    pub(super) fn send(&mut self) {
        self.sent += 1;
        self.last = Some(Instant::now());
    }
}

impl Workspace {
    /// A message that was sent flies off, over everything and in the way of nothing.
    pub(super) fn departure(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        const FROM: (f32, f32) = (0.66, 0.7);
        const TO: (f32, f32) = (0.93, 0.08);
        self.departures.last.filter(|last| last.elapsed() < LONG)?;
        let colour = cx.theme().blue;
        let flight = move |done: f32| {
            let across = (TO.0 - FROM.0).mul_add(done, FROM.0);
            let down = (TO.1 - FROM.1).mul_add(done, FROM.1);
            let trail = canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let at = |across: f32, down: f32| {
                        bounds.origin + point(bounds.size.width * across, bounds.size.height * down)
                    };
                    let behind = 0.55f32.mul_add(-done, 1.) * done;
                    let tail = at(
                        (TO.0 - FROM.0).mul_add(-behind, across),
                        (TO.1 - FROM.1).mul_add(-behind, down),
                    );
                    let mut path = PathBuilder::fill();
                    path.move_to(tail);
                    path.line_to(at(across, down) + point(px(-6.), px(-6.)));
                    path.line_to(at(across, down) + point(px(6.), px(6.)));
                    path.close();
                    if let Ok(path) = path.build() {
                        let light = linear_gradient(
                            45.,
                            linear_color_stop(colour.opacity(0.), 0.),
                            linear_color_stop(colour.opacity(0.5 * (1. - done.powi(3))), 1.),
                        );
                        window.paint_path(path, light);
                    }
                },
            );
            div()
                .absolute()
                .inset_0()
                .child(trail.absolute().inset_0())
                .child(
                    div()
                        .absolute()
                        .left(relative(across))
                        .top(relative(down))
                        .child(
                            Icon::new(AssetIcon::Send)
                                .with_size(px(30.))
                                .ml(px(-15.))
                                .mt(px(-15.))
                                .text_color(colour),
                        ),
                )
                .opacity(1. - done.powi(6))
        };
        Some(div().absolute().inset_0().with_animation(
            ("sent", self.departures.sent),
            Animation::new(LONG).with_easing(settle),
            move |view, done| view.when(done < 1., |view| view.child(flight(done))),
        ))
    }
}
